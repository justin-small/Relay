#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! A Blackmagic device keeps the building it is in (#1028): the ref core wrote, never a made-up one, and none for the whole church.

use relay_module_blackmagic::settings::{clean_config, clean_device};
use serde_json::json;

#[test]
fn a_device_keeps_a_building_ref_and_drops_anything_else() {
    let kept = clean_device(&json!({"id": "d1", "host": "10.0.0.5", "building": "building:relay:00ff11aa22bb33cc"}), "").unwrap();
    assert_eq!(kept["building"], "building:relay:00ff11aa22bb33cc");
    for bad in [json!("main"), json!("building:relay:"), json!("building:relay:XYZ"), json!("place:relay:1"), json!(7), json!(null)] {
        let made = clean_device(&json!({"id": "d1", "host": "10.0.0.5", "building": bad}), "").unwrap();
        assert_eq!(made.get("building"), None, "{bad} is not a building");
    }
    assert_eq!(clean_device(&json!({"id": "d2", "host": "10.0.0.6"}), "").unwrap().get("building"), None, "none means the whole church");
}

#[test]
fn the_saved_settings_keep_the_building() {
    let cfg = clean_config(&json!({"devices": [{"id": "d1", "host": "10.0.0.5", "building": "building:relay:00ff11aa22bb33cc"}, {"id": "d2", "host": "10.0.0.6"}]}));
    assert_eq!(cfg["devices"][0]["building"], "building:relay:00ff11aa22bb33cc");
    assert_eq!(cfg["devices"][1].get("building"), None);
}
